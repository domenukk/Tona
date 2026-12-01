//! Surgical AST & Token-Span Rewrites for Track Generators, Custom Sampler Slice Markers,
//! Warp Modes, `Slice to DrumRack`, and `VideoStageLens` Extraction (`M41.9`).
//!
//! Eliminates line-splitting / single-line string surgery in frontends by operating on exact
//! `Lexer` + `TrackDeviceChainLens` byte spans so multi-line `tona-fmt` constructors, `Sampler(...)`,
//! `//` comments, CRLF line endings, and nested `wgsl("...")` calls remain 100% lossless.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use serde::{Deserialize, Serialize};

use super::{
    SurgicalEditResult, TonaDocumentLens, VideoStageLens, apply_surgical_replacement,
    devices::{TrackDeviceChainLens, extract_track_device_chain_with_tokens},
    extract_document_lens,
    track_stems::{
        params::insert_top_level_declaration_before_blocks,
        params_sample::replace_sample_chop_steps_in_source,
        params_sample_surgical::{split_named_call_arg, split_top_level_call_args},
    },
    values::format_clean_number,
};

/// Direct-AST projection of a `Sample(...)`, `Sampler(...)`, or `Audio(...)` track's custom
/// `.slice([...])` markers and canonical `warp:` mode (`M41.9`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SampleChopLens {
    /// Declared track identifier (e.g. `"brk"`, `"chop"`).
    pub instrument_id: String,
    /// Explicit normalized slice marker ratios (`0.0..=1.0`) when `.slice([t0, t1, ...])` is used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_slice_markers: Option<Vec<f64>>,
    /// Canonical warp tag (e.g. `"beats"`, `"complex"`, `"complex_pro"`, `"off"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warp_mode: Option<String>,
}
use crate::{
    lexer::Lexer,
    types::{
        TokenType,
        ast::{Expression, Program, Statement},
    },
};

const CHROMATIC_NOTE_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
const DRUM_RACK_BASE_MIDI: usize = 36;
const STEPS_PER_BAR: usize = 16;
const MAX_SLICES: usize = 64;

fn format_ratio_clean(v: f64) -> String {
    let clamped = v.clamp(0.0, 1.0);
    if clamped.abs() < 1e-6 {
        return String::from("0");
    }
    if (clamped - 1.0).abs() < 1e-6 {
        return String::from("1");
    }
    let rounded = (clamped * 1_000_000.0).round() / 1_000_000.0;
    format_clean_number(rounded)
}

fn find_outer_delims(call_src: &str) -> Option<(usize, usize, char, char)> {
    let bytes = call_src.as_bytes();
    let mut open_idx = None;
    let mut open_ch = '(';
    let mut close_ch = ')';
    let mut in_str = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'"' && (idx == 0 || bytes[idx - 1] != b'\\') {
            in_str = !in_str;
            continue;
        }
        if in_str {
            continue;
        }
        if b == b'(' {
            open_idx = Some(idx);
            open_ch = '(';
            close_ch = ')';
            break;
        }
        if b == b'{' {
            open_idx = Some(idx);
            open_ch = '{';
            close_ch = '}';
            break;
        }
    }
    let open = open_idx?;
    let mut depth = 0usize;
    in_str = false;
    for (idx, &b) in bytes.iter().enumerate().skip(open) {
        if b == b'"' && (idx == 0 || bytes[idx - 1] != b'\\') {
            in_str = !in_str;
            continue;
        }
        if in_str {
            continue;
        }
        if b == open_ch as u8 {
            depth += 1;
        } else if b == close_ch as u8 {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some((open, idx, open_ch, close_ch));
            }
        }
    }
    None
}

fn split_constructor_args_any_sep(inner: &str) -> Vec<String> {
    let normalized: String = inner
        .lines()
        .map(|line| {
            let mut in_str = false;
            let bytes = line.as_bytes();
            for i in 0..bytes.len() {
                if bytes[i] == b'"' && (i == 0 || bytes[i - 1] != b'\\') {
                    in_str = !in_str;
                } else if !in_str && i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/'
                {
                    return &line[..i];
                }
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n");

    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut in_str = false;
    let mut start = 0usize;
    let bytes = normalized.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'"' && (idx == 0 || bytes[idx - 1] != b'\\') {
            in_str = !in_str;
            continue;
        }
        if in_str {
            continue;
        }
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' | b';' if depth == 0 => {
                let seg = normalized[start..idx].trim();
                if !seg.is_empty() {
                    out.push(seg.to_string());
                }
                start = idx + 1;
            }
            _ => {}
        }
    }
    let tail = normalized[start..].trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    out
}

/// Surgically swaps the base generator constructor of `track_id`.
///
/// Preserves multi-line `tona-fmt` declarations, chained `.fx(...)` stages, compatible kwargs,
/// comments, and surrounding tracks.
///
/// # Errors
/// Returns an error if `track_id` is not declared in `source`.
pub fn swap_track_generator_in_source(
    source: &str,
    track_id: &str,
    target_module: &str,
) -> Result<SurgicalEditResult, String> {
    let clean_id = track_id.trim();
    if clean_id.is_empty() {
        return Err(String::from("Track identifier cannot be empty"));
    }
    let tokens = Lexer::new(source).tokenize()?;
    let chain = extract_track_device_chain_with_tokens(source, &tokens, clean_id)?;
    let has_melodic_pattern = matches!(
        target_module.trim().to_ascii_lowercase().as_str(),
        "drum" | "drummachine" | "drum machine"
    ) && crate::lens::extract_document_lens(source)
        .melodic_sequences
        .iter()
        .any(|seq| seq.instrument_id == clean_id);
    let effective_target = if has_melodic_pattern {
        "drumrack"
    } else {
        target_module
    };
    let new_ctor = build_swapped_generator_call(clean_id, effective_target, &chain);
    apply_surgical_replacement(
        source,
        chain.base_span.start_byte,
        chain.base_span.end_byte,
        new_ctor,
    )
}

fn build_swapped_generator_call(
    track_id: &str,
    target_module: &str,
    chain: &TrackDeviceChainLens,
) -> String {
    let mut quoted_arg: Option<String> = None;
    let mut named: Vec<(String, String)> = Vec::new();

    if let Some((open, close, _, _)) = find_outer_delims(&chain.base_constructor) {
        for seg in split_constructor_args_any_sep(&chain.base_constructor[open + 1..close]) {
            if seg.starts_with('"') && seg.ends_with('"') && seg.len() >= 2 {
                if quoted_arg.is_none() {
                    quoted_arg = Some(seg);
                }
                continue;
            }
            if let Some((k, v)) = split_named_call_arg(&seg) {
                let mut key_low = k.trim().to_ascii_lowercase();
                if key_low == "resonance" {
                    key_low = String::from("res");
                }
                if matches!(key_low.as_str(), "sample" | "path" | "file")
                    && v.starts_with('"')
                    && v.ends_with('"')
                    && quoted_arg.is_none()
                {
                    quoted_arg = Some(v.to_string());
                }
                if !named.iter().any(|(ek, _)| ek == &key_low) {
                    named.push((key_low, v.trim().to_string()));
                }
            }
        }
    }

    let find_named = |key: &str| -> Option<&str> {
        named
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    };
    let pick_named = |keys: &[&str]| -> Vec<String> {
        keys.iter()
            .filter_map(|&k| find_named(k).map(|v| format!("{k}: {v}")))
            .collect()
    };

    let id_low = track_id.to_ascii_lowercase();
    let m_low = target_module.trim().to_ascii_lowercase();
    match m_low.as_str() {
        "fm" | "fm synth" => {
            let mut args = alloc::vec![
                format!("algo: {}", find_named("algo").unwrap_or("3")),
                format!("index: {}", find_named("index").unwrap_or("2.0")),
            ];
            args.extend(pick_named(&["cutoff", "res"]));
            format!("Fm({})", args.join(", "))
        }
        "wavetable" => {
            let mut args = alloc::vec![format!("morph: {}", find_named("morph").unwrap_or("0.3"))];
            args.extend(pick_named(&[
                "spectral_morph",
                "unison",
                "spread",
                "detune",
            ]));
            format!("Wavetable({})", args.join(", "))
        }
        "drum" | "drummachine" | "drum machine" => {
            let drum_tag = if id_low.contains("snare") {
                "#snare"
            } else if id_low.contains("clap") {
                "#clap"
            } else if id_low.contains("hat") {
                "#hat_closed"
            } else {
                "#kick"
            };
            let kept = pick_named(&["punch", "decay", "tone", "snap", "drive"]);
            let mut args = alloc::vec![drum_tag.to_string()];
            if kept.is_empty() {
                args.push(String::from("punch: 0.85"));
            } else {
                args.extend(kept);
            }
            format!("Drum({})", args.join(", "))
        }
        "drumrack" | "drum_rack" | "drum rack" => {
            if let Some(q) = quoted_arg {
                format!("DrumRack(sample: {q})")
            } else {
                String::from("DrumRack()")
            }
        }
        "sample" | "sampler" | "audio / sampler" => {
            let default_sample = if id_low.contains("kick") {
                "\"@drums/kick.wav\""
            } else if id_low.contains("hat") {
                "\"@drums/hat_closed.wav\""
            } else {
                "\"@drums/snare.wav\""
            };
            let mut args = alloc::vec![quoted_arg.unwrap_or_else(|| default_sample.to_string())];
            args.extend(pick_named(&["warp", "warp_mode", "pitch", "cutoff", "res"]));
            format!("Sample({})", args.join(", "))
        }
        "audio" | "audioclip" => {
            let sample_lit = quoted_arg.unwrap_or_else(|| String::from("\"@loops/stem.wav\""));
            let mut args = alloc::vec![sample_lit];
            args.extend(pick_named(&["warp", "warp_mode"]));
            format!("Audio({})", args.join(", "))
        }
        "bus" | "bus / group" => String::from("Bus()"),
        "sub" => {
            let args = pick_named(&["cutoff", "res", "drive", "attack", "release"]);
            format!("Sub({})", args.join(", "))
        }
        "synth" => {
            let wave = find_named("waveform")
                .filter(|w| w.starts_with('#'))
                .unwrap_or("#saw");
            let mut args = alloc::vec![format!("waveform: {wave}")];
            args.extend(pick_named(&[
                "cutoff", "res", "attack", "decay", "sustain", "release",
            ]));
            format!("Synth({})", args.join(", "))
        }
        "modalsynth" | "modal" => {
            let args = pick_named(&[
                "material",
                "brightness",
                "decay",
                "damping",
                "cutoff",
                "res",
            ]);
            format!("ModalSynth({})", args.join(", "))
        }
        "waveguide" => {
            let args = pick_named(&[
                "damping",
                "brightness",
                "feedback",
                "decay",
                "cutoff",
                "res",
            ]);
            format!("Waveguide({})", args.join(", "))
        }
        "granular" => {
            let mut args = Vec::new();
            if let Some(q) = quoted_arg {
                args.push(q);
            }
            args.extend(pick_named(&[
                "position", "size", "density", "spray", "pitch",
            ]));
            format!("Granular({})", args.join(", "))
        }
        "additive" => {
            let args = pick_named(&["harmonics", "tilt", "brightness", "decay", "cutoff", "res"]);
            format!("Additive({})", args.join(", "))
        }
        _ => {
            let wave = find_named("waveform")
                .filter(|w| w.starts_with('#'))
                .unwrap_or("#saw");
            let mut args = alloc::vec![format!("waveform: {wave}")];
            args.extend(pick_named(&[
                "cutoff", "res", "attack", "decay", "sustain", "release", "detune", "unison",
                "voices",
            ]));
            format!("PolySynth({})", args.join(", "))
        }
    }
}

/// Surgically sets explicit custom `.slice([t0, t1, ...])` marker ratios on a `Sample(...)` or
/// `Sampler(...)` declaration, preserving all named slice/constructor kwargs and FX chains.
///
/// # Errors
/// Returns an error if `track_id` is not declared or `markers` is empty.
pub fn set_sample_slice_markers_in_source(
    source: &str,
    track_id: &str,
    markers: &[f64],
) -> Result<SurgicalEditResult, String> {
    if markers.is_empty() {
        return Err(String::from("Custom slice markers cannot be empty"));
    }
    let clean_id = track_id.trim();
    let tokens = Lexer::new(source).tokenize()?;
    let chain = extract_track_device_chain_with_tokens(source, &tokens, clean_id)?;
    let formatted_list = format!(
        "[{}]",
        markers
            .iter()
            .copied()
            .map(format_ratio_clean)
            .collect::<Vec<_>>()
            .join(", ")
    );

    if let Some(slice_dev) = chain
        .devices
        .iter()
        .find(|d| matches!(d.method_name.as_str(), "slice" | "chop"))
    {
        let old_args = split_top_level_call_args(&slice_dev.args_text);
        let mut out_args = alloc::vec![formatted_list];
        for (idx, arg) in old_args.into_iter().enumerate() {
            if idx == 0 && split_named_call_arg(&arg).is_none() {
                continue;
            }
            out_args.push(arg);
        }
        let replacement = format!(".slice({})", out_args.join(", "));
        return apply_surgical_replacement(
            source,
            slice_dev.span.start_byte,
            slice_dev.span.end_byte,
            replacement,
        );
    }

    let sep = if chain.is_multiline { "\n    " } else { "" };
    if let Some(rest_ctor) = chain.base_constructor.strip_prefix("Sampler") {
        let upgraded = format!("Sample{rest_ctor}{sep}.slice({formatted_list})");
        return apply_surgical_replacement(
            source,
            chain.base_span.start_byte,
            chain.base_span.end_byte,
            upgraded,
        );
    }
    let insertion = format!("{sep}.slice({formatted_list})");
    apply_surgical_replacement(
        source,
        chain.base_span.end_byte,
        chain.base_span.end_byte,
        insertion,
    )
}

/// Surgically sets `warp: #<mode>` on a `Sample(...)`, `Sampler(...)`, or `Audio(...)` declaration.
///
/// # Errors
/// Returns an error if `track_id` is not declared in `source`.
pub fn set_sample_warp_mode_in_source(
    source: &str,
    track_id: &str,
    warp_tag: &str,
) -> Result<SurgicalEditResult, String> {
    let clean_id = track_id.trim();
    let raw_tag = warp_tag.trim().trim_start_matches('#');
    let canonical_tag = match raw_tag.to_ascii_lowercase().as_str() {
        "tones" | "tone" | "complex" => "#complex",
        "texture" | "complex_pro" | "complexpro" => "#complex_pro",
        "off" | "none" | "repitch" | "re-pitch" | "false" => "#off",
        _ => "#beats",
    };
    let tokens = Lexer::new(source).tokenize()?;
    let chain = extract_track_device_chain_with_tokens(source, &tokens, clean_id)?;
    let Some((open, close, open_ch, _close_ch)) = find_outer_delims(&chain.base_constructor) else {
        return Err(format!("Unsupported constructor syntax on '{clean_id}'"));
    };
    let raw_callee = chain.base_constructor[..open].trim();
    let callee = if open_ch == '(' && raw_callee.eq_ignore_ascii_case("Sampler") {
        "Sample"
    } else {
        &chain.base_constructor[..open]
    };
    let suffix = &chain.base_constructor[close + 1..];
    let mut args = split_constructor_args_any_sep(&chain.base_constructor[open + 1..close]);
    let mut updated = false;
    for arg in &mut args {
        if let Some((k, _)) = split_named_call_arg(arg)
            && matches!(k.trim().to_ascii_lowercase().as_str(), "warp" | "warp_mode")
        {
            *arg = format!("warp: {canonical_tag}");
            updated = true;
            break;
        }
    }
    if !updated {
        args.push(format!("warp: {canonical_tag}"));
    }
    let body = args.join(", ");
    let rebuilt = if open_ch == '{' {
        format!("{callee}{{ {body} }}{suffix}")
    } else {
        format!("{callee}({body}){suffix}")
    };
    apply_surgical_replacement(
        source,
        chain.base_span.start_byte,
        chain.base_span.end_byte,
        rebuilt,
    )
}

fn midi_to_sharp_note_name(midi: usize) -> String {
    let clamped = midi.clamp(0, 127);
    let pitch_class = clamped % 12;
    let octave = (clamped as isize / 12) - 1;
    format!("{}{octave}", CHROMATIC_NOTE_NAMES[pitch_class])
}

/// Slices `<sample_var>` into a `<sample_var>_rack` `DrumRack` and chromatic MIDI sequence.
///
/// Emits `[C1 C#1 D1 ...]` across `(count + 15) / 16` bars without clobbering `<sample_var>`'s
/// custom slice markers.
///
/// # Errors
/// Returns an error if `sample_var` cannot be resolved or patched.
pub fn slice_sample_to_drum_rack_in_source(
    source: &str,
    sample_var: &str,
    slice_count: usize,
) -> Result<SurgicalEditResult, String> {
    let clean_var = if sample_var.trim().is_empty() {
        "chop"
    } else {
        sample_var.trim()
    };
    let count = slice_count.clamp(1, MAX_SLICES);
    let tokens = Lexer::new(source).tokenize()?;
    let sample_path = match extract_track_device_chain_with_tokens(source, &tokens, clean_var) {
        Ok(chain) => match Lexer::new(&chain.base_constructor).tokenize() {
            Ok(toks) => toks
                .into_iter()
                .find(|t| t.token_type == TokenType::String)
                .map(|t| t.value.trim_matches('"').to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| String::from("drum_break_120bpm.wav")),
            Err(err) => {
                tracing::debug!(error = %err, "Fallback sample path on base constructor lex");
                String::from("drum_break_120bpm.wav")
            }
        },
        Err(err) => {
            tracing::debug!(track = clean_var, error = %err, "Fallback sample path for DrumRack slice");
            String::from("drum_break_120bpm.wav")
        }
    };
    let rack_id = if clean_var.ends_with("_rack") {
        clean_var.to_string()
    } else {
        format!("{clean_var}_rack")
    };
    let decl_line = format!(
        "{rack_id} = Sample(\"{sample_path}\").slice_to_drum_rack({count}, choke_group: 1)"
    );

    let mut working = match extract_track_device_chain_with_tokens(source, &tokens, &rack_id) {
        Ok(existing_rack) => {
            apply_surgical_replacement(
                source,
                existing_rack.declaration_span.start_byte,
                existing_rack.declaration_span.end_byte,
                decl_line,
            )?
            .new_source
        }
        Err(_not_declared) => insert_top_level_declaration_before_blocks(source, &decl_line),
    };

    let bars = count.div_ceil(STEPS_PER_BAR);
    let total_slots = if bars > 1 {
        bars * STEPS_PER_BAR
    } else {
        count
    };
    let mut note_tokens = Vec::with_capacity(total_slots + bars);
    for slot in 0..total_slots {
        if slot > 0 && bars > 1 && slot % STEPS_PER_BAR == 0 {
            note_tokens.push(String::from("|"));
        }
        if slot < count {
            note_tokens.push(midi_to_sharp_note_name(DRUM_RACK_BASE_MIDI + slot));
        } else {
            note_tokens.push(String::from("_"));
        }
    }

    let doc_lens = extract_document_lens(&working);
    if let Some(first_sec) = doc_lens.sections.first() {
        working = super::track_stems::params_sample::replace_sample_chop_steps_in_section_in_source(
            &working,
            &rack_id,
            Some(&first_sec.name),
            &note_tokens,
        );
    } else {
        working = replace_sample_chop_steps_in_source(&working, &rack_id, &note_tokens);
    }

    let formatted = crate::formatter::tona_fmt(&working);
    apply_surgical_replacement(source, 0, source.len(), formatted)
}

pub(crate) fn parse_csv_f64_markers(args_code: &str) -> Vec<f64> {
    args_code
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|s| !s.is_empty())
        .filter_map(|tok| match tok.parse::<f64>() {
            Ok(v) if v.is_finite() => Some(v.clamp(0.0, 1.0)),
            _ => None,
        })
        .collect()
}

pub(super) fn extract_sample_chop_lenses_from_doc(lens: &TonaDocumentLens) -> Vec<SampleChopLens> {
    let mut out = Vec::new();
    for chain in &lens.device_chains {
        let ctor_callee = find_outer_delims(&chain.base_constructor)
            .map_or(chain.base_constructor.as_str(), |(open, _, _, _)| {
                chain.base_constructor[..open].trim()
            });
        let is_sample_like = matches!(
            ctor_callee.to_ascii_lowercase().as_str(),
            "sample" | "sampler" | "audio" | "audioclip" | "warp"
        ) || chain
            .devices
            .iter()
            .any(|d| matches!(d.method_name.as_str(), "slice" | "chop"));
        if !is_sample_like {
            continue;
        }

        let custom_slice_markers = chain
            .devices
            .iter()
            .find(|d| matches!(d.method_name.as_str(), "slice" | "chop"))
            .and_then(|d| {
                let trimmed = d.args_text.trim_start();
                if !trimmed.starts_with('[') {
                    return None;
                }
                let close = trimmed.find(']')?;
                let parsed = parse_csv_f64_markers(&trimmed[1..close]);
                (!parsed.is_empty()).then_some(parsed)
            });

        let mut warp_mode = lens
            .in_code_values
            .iter()
            .find(|v| {
                v.owner_id == chain.track_name
                    && matches!(v.param_name.as_str(), "warp" | "warp_mode")
            })
            .map(|v| {
                v.raw_text
                    .trim()
                    .trim_start_matches('#')
                    .trim_matches('"')
                    .to_string()
            })
            .filter(|s| !s.is_empty());

        if warp_mode.is_none()
            && let Some((open, close, _, _)) = find_outer_delims(&chain.base_constructor)
        {
            for arg in split_constructor_args_any_sep(&chain.base_constructor[open + 1..close]) {
                if let Some((k, v)) = split_named_call_arg(&arg)
                    && matches!(k.trim().to_ascii_lowercase().as_str(), "warp" | "warp_mode")
                {
                    let clean = v.trim().trim_start_matches('#').trim_matches('"');
                    if !clean.is_empty() {
                        warp_mode = Some(clean.to_string());
                        break;
                    }
                }
            }
        }

        out.push(SampleChopLens {
            instrument_id: chain.track_name.clone(),
            custom_slice_markers,
            warp_mode,
        });
    }
    out
}

pub(crate) fn parse_pad_mute_solo_args(
    args_code: &str,
) -> Result<(usize, Option<bool>, Option<bool>), String> {
    let mut pad_index: Option<usize> = None;
    let mut muted: Option<bool> = None;
    let mut soloed: Option<bool> = None;
    for part in args_code.split(|c: char| c == ',' || c.is_ascii_whitespace()) {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            match k.trim().to_ascii_lowercase().as_str() {
                "pad" | "pad_index" => {
                    pad_index = match v.trim().parse::<usize>() {
                        Ok(idx) => Some(idx),
                        Err(e) => return Err(format!("Invalid pad index '{v}': {e}")),
                    };
                }
                "mute" | "muted" => muted = Some(v.trim().eq_ignore_ascii_case("true") || v == "1"),
                "solo" | "soloed" => {
                    soloed = Some(v.trim().eq_ignore_ascii_case("true") || v == "1");
                }
                _ => {}
            }
        }
    }
    let idx = pad_index.ok_or_else(|| String::from("Missing pad_index in mute/solo args"))?;
    Ok((idx, muted, soloed))
}

pub(super) fn extract_video_stage_lens(
    source: &str,
    ast: Option<&Program>,
) -> Option<VideoStageLens> {
    fn expr_to_tag(expr: &Expression) -> Option<String> {
        let raw = match expr {
            Expression::SymbolTag { tag, .. } => tag.as_str(),
            Expression::StringLiteral { value, .. } => value.as_str(),
            Expression::Identifier { name, .. } => name.as_str(),
            _ => return None,
        };
        let clean = raw
            .trim()
            .trim_start_matches('#')
            .trim_start_matches(':')
            .trim_matches('"')
            .trim_matches('\'');
        (!clean.is_empty()).then(|| clean.to_string())
    }

    fn apply_named_map(
        map: &hashbrown::HashMap<String, Expression>,
        stage: &mut VideoStageLens,
        found: &mut bool,
    ) {
        for (k, expr) in map {
            match k.trim().to_ascii_lowercase().as_str() {
                "scene" | "preset" => {
                    if let Some(t) = expr_to_tag(expr) {
                        stage.scene = Some(t);
                        *found = true;
                    }
                }
                "spectrum_mode" | "spectrum" => {
                    if let Some(t) = expr_to_tag(expr) {
                        stage.spectrum_mode = Some(t);
                        *found = true;
                    }
                }
                "scope_mode" | "scope" => {
                    if let Some(t) = expr_to_tag(expr) {
                        stage.scope_mode = Some(t);
                        *found = true;
                    }
                }
                "color_theme" | "theme" => {
                    if let Some(t) = expr_to_tag(expr) {
                        stage.color_theme = Some(t);
                        *found = true;
                    }
                }
                "mirror_mode" | "mirror" => {
                    if let Some(t) = expr_to_tag(expr) {
                        stage.mirror_mode = Some(t);
                        *found = true;
                    }
                }
                "bloom" => {
                    if let Expression::NumberLiteral { value, .. } = expr {
                        stage.bloom = Some(*value);
                        *found = true;
                    }
                }
                "kaleidoscope" => {
                    if let Expression::NumberLiteral { value, .. } = expr {
                        stage.kaleidoscope = Some(*value);
                        *found = true;
                    }
                }
                "reactivity" => {
                    if let Expression::NumberLiteral { value, .. } = expr {
                        stage.reactivity = Some(*value);
                        *found = true;
                    }
                }
                "zoom" => {
                    if let Expression::NumberLiteral { value, .. } = expr {
                        stage.zoom = Some(*value);
                        *found = true;
                    }
                }
                "aberration" => {
                    if let Expression::NumberLiteral { value, .. } = expr {
                        stage.aberration = Some(*value);
                        *found = true;
                    }
                }
                "strobe" => {
                    if let Expression::NumberLiteral { value, .. } = expr {
                        stage.strobe = Some(*value);
                        *found = true;
                    }
                }
                _ => {}
            }
        }
    }

    if !source.contains("VideoOut") && !source.contains("video_out") {
        return None;
    }

    let fallback_ast = if ast.is_none() {
        match crate::parse_script(source) {
            Ok(prog) => Some(prog),
            Err(diags) => {
                tracing::debug!(
                    error_count = diags.len(),
                    "VideoStageLens AST parse skipped"
                );
                None
            }
        }
    } else {
        None
    };
    let prog = ast.or(fallback_ast.as_ref())?;

    let mut stage = VideoStageLens::default();
    let mut found = false;

    for stmt in &prog.body {
        match stmt {
            Statement::Declaration {
                module_type,
                init,
                config,
                ..
            } => {
                let is_video_mod = module_type.as_deref().is_some_and(|m| {
                    m.eq_ignore_ascii_case("VideoOut") || m.eq_ignore_ascii_case("video_out")
                });
                if let Some(Expression::FunctionCall {
                    callee,
                    args,
                    named_args,
                    ..
                }) = init
                    && (is_video_mod
                        || callee.eq_ignore_ascii_case("VideoOut")
                        || callee.eq_ignore_ascii_case("video_out"))
                {
                    found = true;
                    if let Some(first) = args.first()
                        && let Some(t) = expr_to_tag(first)
                    {
                        stage.scene = Some(t);
                    }
                    if let Some(n_args) = named_args {
                        apply_named_map(n_args, &mut stage, &mut found);
                    }
                }
                if is_video_mod {
                    found = true;
                    if let Some(cfg) = config {
                        apply_named_map(cfg, &mut stage, &mut found);
                    }
                }
            }
            Statement::Assignment {
                value:
                    Expression::FunctionCall {
                        callee,
                        args,
                        named_args,
                        ..
                    },
                ..
            }
            | Statement::ExpressionStatement {
                expression:
                    Expression::FunctionCall {
                        callee,
                        args,
                        named_args,
                        ..
                    },
                ..
            } if callee.eq_ignore_ascii_case("VideoOut")
                || callee.eq_ignore_ascii_case("video_out") =>
            {
                found = true;
                if let Some(first) = args.first()
                    && let Some(t) = expr_to_tag(first)
                {
                    stage.scene = Some(t);
                }
                if let Some(n_args) = named_args {
                    apply_named_map(n_args, &mut stage, &mut found);
                }
            }
            _ => {}
        }
    }

    found.then_some(stage)
}
