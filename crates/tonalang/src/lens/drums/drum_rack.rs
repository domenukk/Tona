//! Multi-Pad `DrumRack` Lens, Per-Pad Sample/Choke Mutators & Pattern Swing/Groove (`M39.8`).
//!
//! Extracts 16-pad `DrumRack` configurations (`C1`..`D#2`, MIDI `36..=51`) from `.tona` source,
//! mutates per-pad sample paths, choke groups (`0` = Off, `1..=4`), gain, pan, and tune into
//! canonical compilable `Tona`, and edits per-pattern `.swing(...)` & canonical `groove: #tag`.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use serde::{Deserialize, Serialize};

use super::{
    ByteSpan, Lexer, SurgicalEditResult, Token, TokenType, apply_surgical_replacement,
    extract_drum_patterns, format_clean_number,
};

/// Canonical 16-pad `DrumRack` layout (`C1`..`D#2`, MIDI `36..=51`).
pub const DRUM_RACK_PAD_SPECS: [(u8, &str, &str, u8); 16] = [
    (36, "C1", "kick", 0),
    (37, "C#1", "rim", 0),
    (38, "D1", "snare", 0),
    (39, "D#1", "clap", 0),
    (40, "E1", "tom_lo", 0),
    (41, "F1", "tom_mid", 0),
    (42, "F#1", "hat_c", 1),
    (43, "G1", "tom_hi", 0),
    (44, "G#1", "shaker", 1),
    (45, "A1", "perc", 0),
    (46, "A#1", "hat_o", 1),
    (47, "B1", "conga_lo", 0),
    (48, "C2", "conga_hi", 0),
    (49, "C#2", "crash", 0),
    (50, "D2", "cowbell", 0),
    (51, "D#2", "ride", 0),
];

/// Canonical `SPEC.md` §4 groove template tags.
pub const CANONICAL_GROOVE_TAGS: &[&str] = &[
    "#straight",
    "#vintage_swing",
    "#swing62",
    "#shuffle",
    "#funk",
    "#dilla",
    "#cumbia",
    "#french_touch",
    "#outrun",
    "#arp16",
    "#laidback",
];

/// Single pad configuration inside a 16-pad [`DrumRackLens`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrumRackPadLens {
    /// 0-indexed pad slot (`0..16`).
    pub pad_index: usize,
    /// Trigger MIDI note (`36..=51`, `C1`..`D#2`).
    pub midi_note: u8,
    /// Canonical note name (`"C1"`..`"D#2"`).
    pub note_name: String,
    /// Canonical voice name (`"kick"`, `"snare"`, `"hat_c"`, `"hat_o"`, etc.).
    pub voice_name: String,
    /// Assigned sample file path when a custom sample is bound to this pad.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_path: Option<String>,
    /// Choke group (`0` = Off, `1..=4` = mutual mute group, e.g. closed hat choking open hat).
    pub choke_group: u8,
    /// Linear pad gain (`0.0..=2.0`, default `1.0`).
    pub gain: f32,
    /// Stereo pan (`-1.0..=1.0`, default `0.0`).
    pub pan: f32,
    /// Pad pitch/tune (`0.0..=1.5`, default `0.5`).
    pub tune: f32,
    /// Whether this individual pad is muted (`M41.9`).
    #[serde(default)]
    pub muted: bool,
    /// Whether this individual pad is soloed (`M41.9`).
    #[serde(default)]
    pub soloed: bool,
}

/// Direct-AST projection of a multi-pad `DrumRack` declaration in `.tona` source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrumRackLens {
    /// Track variable identifier (e.g. `"rack"`, `"drums"`).
    pub instrument_id: String,
    /// Exact byte span of the `DrumRack(...)` / `Layer(...)` declaration RHS.
    pub declaration_span: ByteSpan,
    /// All 16 pads (`0..16`).
    pub pads: Vec<DrumRackPadLens>,
}

/// Returns the canonical default 16 pads for a `DrumRack`.
#[must_use]
pub fn default_drum_rack_pads() -> Vec<DrumRackPadLens> {
    DRUM_RACK_PAD_SPECS
        .iter()
        .enumerate()
        .map(
            |(pad_index, &(midi_note, note_name, voice_name, choke_group))| DrumRackPadLens {
                pad_index,
                midi_note,
                note_name: note_name.to_string(),
                voice_name: voice_name.to_string(),
                sample_path: None,
                choke_group,
                gain: 1.0,
                pan: 0.0,
                tune: 0.5,
                muted: false,
                soloed: false,
            },
        )
        .collect()
}

fn voice_name_to_rack_pad_index(voice: &str) -> Option<usize> {
    let low = voice.trim().trim_start_matches('#').to_ascii_lowercase();
    match low.as_str() {
        "kick" | "bd" => Some(0),
        "rim" | "rimshot" => Some(1),
        "snare" | "sd" => Some(2),
        "clap" | "cp" => Some(3),
        "tom_lo" | "tom_3" | "tom3" | "tom" => Some(4),
        "tom_mid" | "tom_2" | "tom2" => Some(5),
        "hat_c" | "hat_closed" | "closed_hat" | "hats" | "hat" | "ch" => Some(6),
        "tom_hi" | "tom_1" | "tom1" => Some(7),
        "shaker" => Some(8),
        "perc" | "percussion" => Some(9),
        "hat_o" | "hat_open" | "open_hat" | "oh" => Some(10),
        "conga_lo" => Some(11),
        "conga_hi" | "conga" => Some(12),
        "crash" => Some(13),
        "cowbell" | "cb" | "clave" => Some(14),
        "ride" => Some(15),
        _ => None,
    }
}

fn find_matching_rparen(tokens: &[Token], lparen_idx: usize) -> Option<usize> {
    if tokens.get(lparen_idx)?.token_type != TokenType::LParen {
        return None;
    }
    let mut depth = 1usize;
    let mut idx = lparen_idx + 1;
    while idx < tokens.len() {
        match tokens[idx].token_type {
            TokenType::LParen => depth += 1,
            TokenType::RParen => {
                depth -= 1;
                if depth == 0 {
                    return Some(idx);
                }
            }
            TokenType::Eof => break,
            _ => {}
        }
        idx += 1;
    }
    None
}

fn split_top_level_args(inner: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut in_str = false;
    let mut start = 0usize;
    let bytes = inner.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' && (i == 0 || bytes[i - 1] != b'\\') {
            in_str = !in_str;
        } else if !in_str {
            match b {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                b',' if depth == 0 => {
                    let seg = inner[start..i].trim();
                    if !seg.is_empty() {
                        parts.push(seg.to_string());
                    }
                    start = i + 1;
                }
                _ => {}
            }
        }
        i += 1;
    }
    let tail = inner[start..].trim();
    if !tail.is_empty() {
        parts.push(tail.to_string());
    }
    parts
}

fn unquote_string(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .map(ToString::to_string)
}

fn parse_signed_number_prefix(raw: &str) -> Option<f32> {
    let trimmed = raw.trim();
    let num_part: String = trimmed
        .chars()
        .take_while(|c| c.is_ascii_digit() || matches!(*c, '.' | '+' | '-'))
        .collect();
    match num_part.parse::<f32>() {
        Ok(val) if val.is_finite() => Some(val),
        _ => None,
    }
}

fn parse_drum_rack_args_into_pads(args_inner: &str, pads: &mut [DrumRackPadLens]) {
    for arg in split_top_level_args(args_inner) {
        let Some((key, val)) = arg.split_once(':') else {
            if let Some(path) = unquote_string(&arg)
                && let Some(pad0) = pads.first_mut()
            {
                pad0.sample_path = Some(path);
            }
            continue;
        };
        let key_t = key.trim();
        let val_t = val.trim();
        if key_t.eq_ignore_ascii_case("sample") {
            if let Some(path) = unquote_string(val_t)
                && let Some(pad0) = pads.first_mut()
            {
                pad0.sample_path = Some(path);
            }
            continue;
        }
        if key_t.eq_ignore_ascii_case("choke_group") || key_t.eq_ignore_ascii_case("choke") {
            if let Some(g) = parse_signed_number_prefix(val_t) {
                let grp = (g.round() as u8).clamp(0, 4);
                for pad in pads.iter_mut() {
                    pad.choke_group = grp;
                }
            }
            continue;
        }
        if let Some((voice, sub)) = key_t.split_once('.')
            && let Some(pad_idx) = voice_name_to_rack_pad_index(voice)
            && let Some(pad) = pads.get_mut(pad_idx)
        {
            match sub.trim().to_ascii_lowercase().as_str() {
                "gain" => {
                    if let Some(v) = parse_signed_number_prefix(val_t) {
                        pad.gain = v.clamp(0.0, 2.0);
                    }
                }
                "pan" => {
                    if let Some(v) = parse_signed_number_prefix(val_t) {
                        pad.pan = v.clamp(-1.0, 1.0);
                    }
                }
                "pitch" | "tune" => {
                    if let Some(v) = parse_signed_number_prefix(val_t) {
                        pad.tune = v.clamp(0.0, 1.5);
                    }
                }
                "choke" | "choke_group" => {
                    if let Some(v) = parse_signed_number_prefix(val_t) {
                        pad.choke_group = (v.round() as u8).clamp(0, 4);
                    }
                }
                "mute" | "muted" => {
                    pad.muted = val_t.eq_ignore_ascii_case("true")
                        || parse_signed_number_prefix(val_t).is_some_and(|v| v > 0.5);
                }
                "solo" | "soloed" => {
                    pad.soloed = val_t.eq_ignore_ascii_case("true")
                        || parse_signed_number_prefix(val_t).is_some_and(|v| v > 0.5);
                }
                _ => {}
            }
        }
    }
}

fn parse_layer_sample_pad_entry(entry: &str, pads: &mut [DrumRackPadLens]) {
    let trimmed = entry.trim();
    let Some(open) = trimmed.find('(') else {
        return;
    };
    let Some(close) = trimmed.rfind(')') else {
        return;
    };
    let callee = trimmed[..open].trim();
    if callee.eq_ignore_ascii_case("DrumRack") {
        parse_drum_rack_args_into_pads(&trimmed[open + 1..close], pads);
        return;
    }
    if !callee.eq_ignore_ascii_case("Sample") && !callee.eq_ignore_ascii_case("Sampler") {
        return;
    }
    let args = split_top_level_args(&trimmed[open + 1..close]);
    let mut path_opt: Option<String> = None;
    let mut choke_opt: Option<u8> = None;
    let mut target_pad: Option<usize> = None;
    for arg in &args {
        if let Some((k, v)) = arg.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            let vt = v.trim();
            if kl == "sample" || kl == "path" {
                path_opt = unquote_string(vt);
            } else if (kl == "choke_group" || kl == "choke")
                && let Some(g) = parse_signed_number_prefix(vt)
            {
                choke_opt = Some((g.round() as u8).clamp(0, 4));
            }
        } else if let Some(p) = unquote_string(arg) {
            path_opt = Some(p);
        }
    }
    if let Some(path) = path_opt {
        let lower_path = path.to_ascii_lowercase();
        for (idx, &(_, _, voice, _)) in DRUM_RACK_PAD_SPECS.iter().enumerate() {
            if lower_path.contains(voice)
                || (voice == "hat_c" && lower_path.contains("closed"))
                || (voice == "hat_o" && lower_path.contains("open"))
            {
                target_pad = Some(idx);
                break;
            }
        }
        let resolved_idx = target_pad.unwrap_or_else(|| {
            pads.iter()
                .position(|p| p.pad_index > 0 && p.sample_path.is_none())
                .unwrap_or(1)
        });
        if let Some(pad) = pads.get_mut(resolved_idx) {
            pad.sample_path = Some(path);
            if let Some(g) = choke_opt {
                pad.choke_group = g;
            }
        }
    }
}

/// Extracts all `DrumRack` declarations (`DrumRack(...)`, `Sample(...).slice_to_drum_rack(...)`,
/// and `Layer(DrumRack(...), ...)`) from `.tona` source and token stream.
#[must_use]
pub fn extract_drum_racks(source: &str, tokens: &[Token]) -> Vec<DrumRackLens> {
    let mut racks = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        if tokens[i].token_type == TokenType::Eof {
            break;
        }
        if tokens[i].token_type == TokenType::Ident
            && tokens
                .get(i + 1)
                .is_some_and(|t| t.token_type == TokenType::Assign)
            && let Some(ctor_tok) = tokens.get(i + 2)
            && matches!(ctor_tok.token_type, TokenType::Ident | TokenType::Sample)
            && tokens
                .get(i + 3)
                .is_some_and(|t| t.token_type == TokenType::LParen)
        {
            let inst_id = tokens[i].value.to_string();
            let ctor_low = ctor_tok.value.to_ascii_lowercase();
            if let Some(rparen) = find_matching_rparen(tokens, i + 3) {
                let rhs_start = ctor_tok.start.offset;
                let mut rhs_end = tokens[rparen].end.offset;
                let mut is_rack = ctor_low == "drumrack";
                let mut pads = default_drum_rack_pads();

                if ctor_low == "drumrack" {
                    let inner_start = tokens[i + 3].end.offset;
                    let inner_end = tokens[rparen].start.offset;
                    if let Some(args_slice) = source.get(inner_start..inner_end) {
                        parse_drum_rack_args_into_pads(args_slice, &mut pads);
                    }
                } else if ctor_low == "layer" {
                    let inner_start = tokens[i + 3].end.offset;
                    let inner_end = tokens[rparen].start.offset;
                    if let Some(args_slice) = source.get(inner_start..inner_end)
                        && args_slice.to_ascii_lowercase().contains("drumrack(")
                    {
                        is_rack = true;
                        for entry in split_top_level_args(args_slice) {
                            parse_layer_sample_pad_entry(&entry, &mut pads);
                        }
                    }
                } else if (ctor_low == "sample" || ctor_low == "sampler")
                    && tokens
                        .get(rparen + 1)
                        .is_some_and(|t| t.token_type == TokenType::Dot)
                    && tokens
                        .get(rparen + 2)
                        .is_some_and(|t| t.value.eq_ignore_ascii_case("slice_to_drum_rack"))
                    && let Some(slice_rparen) = find_matching_rparen(tokens, rparen + 3)
                {
                    is_rack = true;
                    rhs_end = tokens[slice_rparen].end.offset;
                    let inner_start = tokens[i + 3].end.offset;
                    let inner_end = tokens[rparen].start.offset;
                    if let Some(args_slice) = source.get(inner_start..inner_end) {
                        parse_drum_rack_args_into_pads(args_slice, &mut pads);
                    }
                    let slice_inner_start = tokens[rparen + 3].end.offset;
                    let slice_inner_end = tokens[slice_rparen].start.offset;
                    if let Some(slice_args) = source.get(slice_inner_start..slice_inner_end) {
                        parse_drum_rack_args_into_pads(slice_args, &mut pads);
                    }
                }

                if is_rack {
                    racks.push(DrumRackLens {
                        instrument_id: inst_id,
                        declaration_span: ByteSpan {
                            start_byte: rhs_start,
                            end_byte: rhs_end,
                            line: ctor_tok.start.line,
                            column: ctor_tok.start.column,
                        },
                        pads,
                    });
                    i = rparen + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    super::pad_mute_solo::apply_pad_mute_solo_comments(source, &mut racks);
    racks
}

pub(super) fn upsert_named_arg_in_call(
    call_src: &str,
    key: &str,
    value_opt: Option<&str>,
) -> String {
    let Some(open) = call_src.find('(') else {
        return call_src.to_string();
    };
    let Some(close) = call_src.rfind(')') else {
        return call_src.to_string();
    };
    let prefix = &call_src[..open];
    let suffix = &call_src[close + 1..];
    let mut args = split_top_level_args(&call_src[open + 1..close]);
    let mut replaced = false;
    args.retain_mut(|item| {
        if let Some((k, _)) = item.split_once(':')
            && k.trim().eq_ignore_ascii_case(key)
        {
            replaced = true;
            if let Some(new_val) = value_opt {
                *item = format!("{key}: {new_val}");
                true
            } else {
                false
            }
        } else {
            true
        }
    });
    if !replaced && let Some(new_val) = value_opt {
        args.push(format!("{key}: {new_val}"));
    }
    format!("{prefix}({}){suffix}", args.join(", "))
}

fn find_balanced_call_span(rhs: &str, keyword_lower: &str) -> Option<(usize, usize)> {
    let lower = rhs.to_ascii_lowercase();
    let needle = format!("{keyword_lower}(");
    let start = lower.find(&needle)?;
    let bytes = rhs.as_bytes();
    let mut depth = 0usize;
    let mut in_str = false;
    let mut i = start + keyword_lower.len();
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' && (i == 0 || bytes[i - 1] != b'\\') {
            in_str = !in_str;
        } else if !in_str {
            if b == b'(' {
                depth += 1;
            } else if b == b')' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some((start, i + 1));
                }
            }
        }
        i += 1;
    }
    None
}

pub(super) fn locate_inner_drum_rack_call(rhs: &str) -> Option<(usize, usize)> {
    find_balanced_call_span(rhs, "drumrack")
}

pub(super) fn locate_slice_to_drum_rack_call(rhs: &str) -> Option<(usize, usize)> {
    find_balanced_call_span(rhs, "slice_to_drum_rack")
}

/// Surgically updates per-pad gain, pan, tune, and/or choke group on a `DrumRack` declaration,
/// preserving both `DrumRack(...)` and `Sample(...).slice_to_drum_rack(...)` declarations.
///
/// # Errors
/// Returns an error if `rack_id` is not found or `pad_index >= 16`.
pub fn set_drum_rack_pad_param(
    source: &str,
    rack_id: &str,
    pad_index: usize,
    gain: Option<f32>,
    pan: Option<f32>,
    tune: Option<f32>,
    choke_group: Option<u8>,
) -> Result<SurgicalEditResult, String> {
    let Some(&(_, _, voice_name, _)) = DRUM_RACK_PAD_SPECS.get(pad_index) else {
        return Err(format!("DrumRack pad_index {pad_index} must be in 0..16"));
    };
    let tokens = Lexer::new(source).tokenize()?;
    let racks = extract_drum_racks(source, &tokens);
    let rack = racks
        .iter()
        .find(|r| r.instrument_id.eq_ignore_ascii_case(rack_id))
        .ok_or_else(|| format!("DrumRack '{rack_id}' not found in source"))?;
    let rhs = source
        .get(rack.declaration_span.start_byte..rack.declaration_span.end_byte)
        .ok_or_else(|| "Invalid DrumRack declaration byte span".to_string())?;

    let mut updated_rhs = rhs.to_string();
    let (dr_start, dr_end) = if let Some(span) = locate_inner_drum_rack_call(&updated_rhs) {
        span
    } else if let Some(slice_span) = locate_slice_to_drum_rack_call(&updated_rhs) {
        slice_span
    } else {
        return Err(format!(
            "Unsupported DrumRack declaration form for '{rack_id}'; refusing destructive rewrite"
        ));
    };
    let mut dr_call = updated_rhs[dr_start..dr_end].to_string();
    if let Some(g) = gain {
        let clamped = g.clamp(0.0, 2.0);
        let key = format!("{voice_name}.gain");
        let val_str = format_clean_number(f64::from((clamped * 100.0).round() / 100.0));
        dr_call = upsert_named_arg_in_call(&dr_call, &key, Some(&val_str));
    }
    if let Some(p) = pan {
        let clamped = p.clamp(-1.0, 1.0);
        let key = format!("{voice_name}.pan");
        let val_str = format_clean_number(f64::from((clamped * 100.0).round() / 100.0));
        dr_call = upsert_named_arg_in_call(&dr_call, &key, Some(&val_str));
    }
    if let Some(t) = tune {
        let clamped = t.clamp(0.0, 1.5);
        let key = format!("{voice_name}.pitch");
        let val_str = format_clean_number(f64::from((clamped * 100.0).round() / 100.0));
        dr_call = upsert_named_arg_in_call(&dr_call, &key, Some(&val_str));
    }
    if let Some(grp) = choke_group {
        let clamped = grp.clamp(0, 4);
        let key = format!("{voice_name}.choke");
        let val_str = clamped.to_string();
        dr_call = upsert_named_arg_in_call(&dr_call, &key, Some(&val_str));
    }
    updated_rhs.replace_range(dr_start..dr_end, &dr_call);

    apply_surgical_replacement(
        source,
        rack.declaration_span.start_byte,
        rack.declaration_span.end_byte,
        updated_rhs,
    )
}

/// Surgically binds an audio sample path (and optional choke group) to an individual pad (`0..16`)
/// on a `DrumRack` declaration in canonical compilable `.tona`.
///
/// # Errors
/// Returns an error if `rack_id` is not found, `pad_index >= 16`, or `sample_path` is empty.
pub fn bind_drum_rack_pad_sample(
    source: &str,
    rack_id: &str,
    pad_index: usize,
    sample_path: &str,
    choke_group: Option<u8>,
) -> Result<SurgicalEditResult, String> {
    let clean_path = sample_path.trim().trim_matches('"');
    if clean_path.is_empty() {
        return Err("Sample path cannot be empty".to_string());
    }
    let Some(&(_, _, voice_name, default_choke)) = DRUM_RACK_PAD_SPECS.get(pad_index) else {
        return Err(format!("DrumRack pad_index {pad_index} must be in 0..16"));
    };
    let tokens = Lexer::new(source).tokenize()?;
    let racks = extract_drum_racks(source, &tokens);
    let rack = racks
        .iter()
        .find(|r| r.instrument_id.eq_ignore_ascii_case(rack_id))
        .ok_or_else(|| format!("DrumRack '{rack_id}' not found in source"))?;
    let rhs = source
        .get(rack.declaration_span.start_byte..rack.declaration_span.end_byte)
        .ok_or_else(|| "Invalid DrumRack declaration byte span".to_string())?;

    let escaped_path = clean_path.replace('"', "");
    let effective_choke = choke_group.unwrap_or_else(|| {
        rack.pads
            .get(pad_index)
            .map_or(default_choke, |p| p.choke_group)
    });

    if pad_index == 0 {
        let mut updated_rhs = rhs.to_string();
        if let Some((dr_start, dr_end)) = locate_inner_drum_rack_call(&updated_rhs) {
            let quoted = format!("\"{escaped_path}\"");
            let mut dr_call =
                upsert_named_arg_in_call(&updated_rhs[dr_start..dr_end], "sample", Some(&quoted));
            if let Some(grp) = choke_group {
                let key = format!("{voice_name}.choke");
                let val_str = grp.clamp(0, 4).to_string();
                dr_call = upsert_named_arg_in_call(&dr_call, &key, Some(&val_str));
            }
            updated_rhs.replace_range(dr_start..dr_end, &dr_call);
        } else if let Some((sl_start, sl_end)) = locate_slice_to_drum_rack_call(&updated_rhs) {
            if let Some(grp) = choke_group {
                let key = format!("{voice_name}.choke");
                let val_str = grp.clamp(0, 4).to_string();
                let sl_call =
                    upsert_named_arg_in_call(&updated_rhs[sl_start..sl_end], &key, Some(&val_str));
                updated_rhs.replace_range(sl_start..sl_end, &sl_call);
            }
            if let Some((smp_start, smp_end)) = find_balanced_call_span(&updated_rhs, "sample") {
                let smp_slice = &updated_rhs[smp_start..smp_end];
                if let Some(q1) = smp_slice.find('"')
                    && let Some(q2_rel) = smp_slice[q1 + 1..].find('"')
                {
                    let abs_q1 = smp_start + q1;
                    let abs_q2 = abs_q1 + 1 + q2_rel + 1;
                    updated_rhs.replace_range(abs_q1..abs_q2, &format!("\"{escaped_path}\""));
                }
            }
        } else {
            updated_rhs = format!("DrumRack(sample: \"{escaped_path}\")");
        }
        return apply_surgical_replacement(
            source,
            rack.declaration_span.start_byte,
            rack.declaration_span.end_byte,
            updated_rhs,
        );
    }

    // For non-zero pads, wrap/update inside canonical `Layer(DrumRack(...), Sample("...", ...))`
    // and keep the per-pad choke group synchronized on both DrumRack and Sample.
    let sample_call = if effective_choke > 0 {
        format!("Sample(\"{escaped_path}\", choke_group: {effective_choke})")
    } else {
        format!("Sample(\"{escaped_path}\")")
    };

    let mut updated_rhs = if rhs.trim_start().to_ascii_lowercase().starts_with("layer(") {
        let Some(open) = rhs.find('(') else {
            return Err("Malformed Layer(...) declaration".to_string());
        };
        let Some(close) = rhs.rfind(')') else {
            return Err("Malformed Layer(...) declaration".to_string());
        };
        let mut entries = split_top_level_args(&rhs[open + 1..close]);
        let prev_pad_path = rack
            .pads
            .get(pad_index)
            .and_then(|p| p.sample_path.as_deref());
        let mut replaced = false;
        for entry in &mut entries {
            let el = entry.to_ascii_lowercase();
            let matches_existing = el.starts_with("sample(")
                && (prev_pad_path.is_some_and(|pp| entry.contains(pp)) || el.contains(voice_name));
            if matches_existing {
                entry.clone_from(&sample_call);
                replaced = true;
                break;
            }
        }
        if !replaced {
            entries.push(sample_call);
        }
        format!("Layer({})", entries.join(", "))
    } else {
        format!("Layer({rhs}, {sample_call})")
    };

    if let Some((dr_start, dr_end)) = locate_inner_drum_rack_call(&updated_rhs)
        && let Some(grp) = choke_group
    {
        let key = format!("{voice_name}.choke");
        let val_str = grp.clamp(0, 4).to_string();
        let dr_call =
            upsert_named_arg_in_call(&updated_rhs[dr_start..dr_end], &key, Some(&val_str));
        updated_rhs.replace_range(dr_start..dr_end, &dr_call);
    }

    apply_surgical_replacement(
        source,
        rack.declaration_span.start_byte,
        rack.declaration_span.end_byte,
        updated_rhs,
    )
}

/// Sets or updates per-pattern `.swing(amount)` (`0.0..=1.0`) directly on a drum pattern call.
///
/// # Errors
/// Returns an error if `pattern_index` is out of bounds.
pub fn set_drum_pattern_swing(
    source: &str,
    pattern_index: usize,
    swing: f32,
) -> Result<SurgicalEditResult, String> {
    let tokens = Lexer::new(source).tokenize()?;
    let patterns = extract_drum_patterns(source, &tokens);
    let pat = patterns
        .get(pattern_index)
        .ok_or_else(|| format!("Drum pattern index {pattern_index} out of bounds"))?;
    let clamped = swing.clamp(0.0, 1.0);
    let rounded = (clamped * 100.0).round() / 100.0;

    let tail = source.get(pat.call_span.end_byte..).unwrap_or("");
    let line_end = tail.find('\n').unwrap_or(tail.len());
    let line_tail = &tail[..line_end];

    if let Some(swing_rel) = line_tail.find(".swing(")
        && let Some(close_rel) = line_tail[swing_rel..].find(')')
    {
        let abs_start = pat.call_span.end_byte + swing_rel;
        let abs_end = abs_start + close_rel + 1;
        let replacement = if rounded <= 0.005 {
            String::new()
        } else {
            format!(".swing({})", format_clean_number(f64::from(rounded)))
        };
        return apply_surgical_replacement(source, abs_start, abs_end, replacement);
    }

    if rounded <= 0.005 {
        return apply_surgical_replacement(
            source,
            pat.call_span.end_byte,
            pat.call_span.end_byte,
            String::new(),
        );
    }
    let insertion = format!(".swing({})", format_clean_number(f64::from(rounded)));
    apply_surgical_replacement(
        source,
        pat.call_span.end_byte,
        pat.call_span.end_byte,
        insertion,
    )
}

/// Normalizes a groove name (`"vintage_swing"` or `"#vintage_swing"`) to a canonical `SPEC.md` §4 groove tag.
#[must_use]
pub fn normalize_groove_tag(raw: &str) -> Option<&'static str> {
    let clean = raw.trim().trim_start_matches('#').to_ascii_lowercase();
    if let Some(canon) = CANONICAL_GROOVE_TAGS
        .iter()
        .copied()
        .find(|tag| tag.trim_start_matches('#').eq_ignore_ascii_case(&clean))
    {
        return Some(canon);
    }
    match clean.as_str() {
        "swing60" | "swing_60" => Some("#vintage_swing"),
        "swing_62" => Some("#swing62"),
        "swing66" | "swing_66" | "triplet" => Some("#shuffle"),
        _ => crate::evaluator::constants::removed_brand_tag_replacement(&clean)
            .filter(|canon| CANONICAL_GROOVE_TAGS.contains(canon)),
    }
}

/// Sets the canonical `SPEC.md` §4 `groove: #<tag>` template in the script settings header
/// (removing `groove:` when `#straight` is selected).
///
/// # Errors
/// Returns an error if `groove_tag` is not a recognized canonical groove template.
pub fn set_drum_groove_template(
    source: &str,
    groove_tag: &str,
) -> Result<SurgicalEditResult, String> {
    let canonical_tag = normalize_groove_tag(groove_tag)
        .ok_or_else(|| format!("Unknown groove template '{groove_tag}'"))?;
    let is_straight = canonical_tag == "#straight";
    let mut lines: Vec<String> = source.lines().map(ToString::to_string).collect();
    if let Some(idx) = lines.iter().position(|line| {
        let t = line.trim_start();
        t.starts_with("groove:") || t.starts_with("groove ")
    }) {
        if is_straight {
            lines.remove(idx);
        } else {
            lines[idx] = format!("groove: {canonical_tag}");
        }
    } else if !is_straight {
        let insert_idx = lines
            .iter()
            .position(|l| {
                let t = l.trim_start();
                t.starts_with("bpm:") || t.starts_with("scale:") || t.starts_with("root:")
            })
            .map_or(0, |first_setting| {
                let mut idx = first_setting + 1;
                while idx < lines.len() {
                    let t = lines[idx].trim_start();
                    if t.starts_with("bpm:")
                        || t.starts_with("meter:")
                        || t.starts_with("root:")
                        || t.starts_with("scale:")
                        || t.starts_with("swing:")
                        || t.starts_with("seed:")
                        || t.starts_with("kit:")
                    {
                        idx += 1;
                    } else {
                        break;
                    }
                }
                idx
            });
        lines.insert(insert_idx, format!("groove: {canonical_tag}"));
    }
    let mut new_src = lines.join("\n");
    if source.ends_with('\n') && !new_src.ends_with('\n') {
        new_src.push('\n');
    }
    apply_surgical_replacement(source, 0, source.len(), new_src)
}
