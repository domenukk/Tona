//! Per-Pad `DrumRack` Mute & Solo Projection and Surgical `.tona` Persistence (`M41.9`).
//!
//! Persists per-pad mute and solo states on 16-pad `DrumRack` declarations using a canonical,
//! `tona-fmt`-idempotent `// drum_rack_pads: <rack_id> mute=... solo=... gain=...` metadata header
//! paired with live `<voice>.gain: 0` silencing on muted / non-soloed pads so `AudioRuntime` and
//! `DrumRackPadEditorView` stay 100% synchronized with zero compiler diagnostics.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use super::{
    ByteSpan, DRUM_RACK_PAD_SPECS, DrumRackLens, DrumRackPadLens, Lexer, SurgicalEditResult,
    apply_surgical_replacement,
    drum_rack::{
        extract_drum_racks, locate_inner_drum_rack_call, locate_slice_to_drum_rack_call,
        upsert_named_arg_in_call,
    },
    format_clean_number,
};

const PAD_STATE_COMMENT_PREFIX: &str = "// drum_rack_pads:";
const DRUM_RACK_PAD_SLOTS: usize = 16;
const DEFAULT_PAD_GAIN: f32 = 1.0;
const MAX_PAD_GAIN: f32 = 2.0;

#[derive(Debug, Clone, Default)]
pub(super) struct ParsedPadMuteSoloMeta {
    pub muted_mask: u16,
    pub soloed_mask: u16,
    pub saved_gains: [Option<f32>; DRUM_RACK_PAD_SLOTS],
    pub line_span: Option<(usize, usize)>,
}

fn parse_u8_index(raw: &str) -> Option<usize> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut acc = 0usize;
    for b in trimmed.bytes() {
        acc = acc.checked_mul(10)?.checked_add(usize::from(b - b'0'))?;
    }
    (acc < DRUM_RACK_PAD_SLOTS).then_some(acc)
}

fn parse_f32_finite(raw: &str) -> Option<f32> {
    match raw.trim().parse::<f32>() {
        Ok(v) if v.is_finite() => Some(v.clamp(0.0, MAX_PAD_GAIN)),
        _ => None,
    }
}

pub(super) fn find_pad_state_comment_for_rack(
    source: &str,
    rack_id: &str,
) -> Option<ParsedPadMuteSoloMeta> {
    let mut line_start = 0usize;
    for raw_line in source.split('\n') {
        let line_end_with_nl = (line_start + raw_line.len() + 1).min(source.len());
        let trimmed = raw_line.trim();
        if let Some(rest) = trimmed.strip_prefix(PAD_STATE_COMMENT_PREFIX) {
            let mut parts = rest.split_whitespace();
            if let Some(id_tok) = parts.next()
                && id_tok.eq_ignore_ascii_case(rack_id)
            {
                let mut meta = ParsedPadMuteSoloMeta {
                    line_span: Some((line_start, line_end_with_nl)),
                    ..ParsedPadMuteSoloMeta::default()
                };
                for kv in parts {
                    if let Some(csv) = kv.strip_prefix("mute=") {
                        for item in csv.split(',') {
                            if let Some(idx) = parse_u8_index(item) {
                                meta.muted_mask |= 1u16 << idx;
                            }
                        }
                    } else if let Some(csv) = kv.strip_prefix("solo=") {
                        for item in csv.split(',') {
                            if let Some(idx) = parse_u8_index(item) {
                                meta.soloed_mask |= 1u16 << idx;
                            }
                        }
                    } else if let Some(csv) = kv.strip_prefix("gain=") {
                        for pair in csv.split(',') {
                            if let Some((k, v)) = pair.split_once(':')
                                && let Some(idx) = parse_u8_index(k)
                                && let Some(g) = parse_f32_finite(v)
                                && let Some(slot) = meta.saved_gains.get_mut(idx)
                            {
                                *slot = Some(g);
                            }
                        }
                    }
                }
                return Some(meta);
            }
        }
        line_start = line_end_with_nl;
    }
    None
}

pub(super) fn apply_pad_mute_solo_comments(source: &str, racks: &mut [DrumRackLens]) {
    for rack in racks {
        let Some(meta) = find_pad_state_comment_for_rack(source, &rack.instrument_id) else {
            continue;
        };
        for pad in &mut rack.pads {
            let idx = pad.pad_index;
            if idx < DRUM_RACK_PAD_SLOTS {
                pad.muted = (meta.muted_mask & (1u16 << idx)) != 0;
                pad.soloed = (meta.soloed_mask & (1u16 << idx)) != 0;
                if let Some(Some(saved)) = meta.saved_gains.get(idx) {
                    pad.gain = *saved;
                }
            }
        }
    }
}

fn format_pad_state_comment_line(rack_id: &str, pads: &[DrumRackPadLens]) -> Option<String> {
    let any_solo = pads.iter().any(|p| p.soloed);
    let any_mute = pads.iter().any(|p| p.muted);
    if !any_mute && !any_solo {
        return None;
    }
    let mut tokens = Vec::new();
    if any_mute {
        let mute_list: Vec<String> = pads
            .iter()
            .filter(|p| p.muted)
            .map(|p| p.pad_index.to_string())
            .collect();
        tokens.push(format!("mute={}", mute_list.join(",")));
    }
    if any_solo {
        let solo_list: Vec<String> = pads
            .iter()
            .filter(|p| p.soloed)
            .map(|p| p.pad_index.to_string())
            .collect();
        tokens.push(format!("solo={}", solo_list.join(",")));
    }
    let gain_entries: Vec<String> = pads
        .iter()
        .filter(|p| p.muted || (any_solo && !p.soloed))
        .map(|p| {
            let clean_g = format_clean_number(f64::from((p.gain * 100.0).round() / 100.0));
            format!("{}:{clean_g}", p.pad_index)
        })
        .collect();
    if !gain_entries.is_empty() {
        tokens.push(format!("gain={}", gain_entries.join(",")));
    }
    Some(format!(
        "{PAD_STATE_COMMENT_PREFIX} {rack_id} {}",
        tokens.join(" ")
    ))
}

fn find_declaration_line_start(source: &str, decl_span: &ByteSpan) -> usize {
    let clamped = decl_span.start_byte.min(source.len());
    match source.get(..clamped).and_then(|prefix| prefix.rfind('\n')) {
        Some(pos) => pos + 1,
        None => 0,
    }
}

/// Surgically updates per-pad `muted` and/or `soloed` state on a 16-pad `DrumRack` declaration,
/// synchronizing `<voice>.gain: 0` on silenced pads while preserving each pad's true user gain.
///
/// # Errors
/// Returns an error if `rack_id` is not found in `source` or `pad_index >= 16`.
pub fn set_drum_rack_pad_mute_solo(
    source: &str,
    rack_id: &str,
    pad_index: usize,
    muted: Option<bool>,
    soloed: Option<bool>,
) -> Result<SurgicalEditResult, String> {
    if pad_index >= DRUM_RACK_PAD_SLOTS {
        return Err(format!(
            "DrumRack pad_index {pad_index} must be in 0..{DRUM_RACK_PAD_SLOTS}"
        ));
    }
    let tokens = Lexer::new(source).tokenize()?;
    let racks = extract_drum_racks(source, &tokens);
    let rack = racks
        .iter()
        .find(|r| r.instrument_id.eq_ignore_ascii_case(rack_id))
        .ok_or_else(|| format!("DrumRack '{rack_id}' not found in source"))?;
    let mut pads = rack.pads.clone();
    if let Some(target_pad) = pads.get_mut(pad_index) {
        if let Some(m) = muted {
            target_pad.muted = m;
        }
        if let Some(s) = soloed {
            target_pad.soloed = s;
        }
    }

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

    let any_solo = pads.iter().any(|p| p.soloed);
    let mut dr_call = updated_rhs
        .get(dr_start..dr_end)
        .ok_or_else(|| "Invalid inner DrumRack call span".to_string())?
        .to_string();

    for pad in &pads {
        let Some(&(_, _, voice_name, _)) = DRUM_RACK_PAD_SPECS.get(pad.pad_index) else {
            continue;
        };
        let key = format!("{voice_name}.gain");
        let silenced = pad.muted || (any_solo && !pad.soloed);
        if silenced {
            dr_call = upsert_named_arg_in_call(&dr_call, &key, Some("0"));
        } else if (pad.gain - DEFAULT_PAD_GAIN).abs() <= 0.005 {
            dr_call = upsert_named_arg_in_call(&dr_call, &key, None);
        } else {
            let val_str = format_clean_number(f64::from((pad.gain * 100.0).round() / 100.0));
            dr_call = upsert_named_arg_in_call(&dr_call, &key, Some(&val_str));
        }
    }
    updated_rhs.replace_range(dr_start..dr_end, &dr_call);

    let after_rhs = apply_surgical_replacement(
        source,
        rack.declaration_span.start_byte,
        rack.declaration_span.end_byte,
        updated_rhs,
    )?;

    let comment_opt = format_pad_state_comment_line(&rack.instrument_id, &pads);
    let existing_meta = find_pad_state_comment_for_rack(&after_rhs.new_source, &rack.instrument_id);
    let final_src = match (existing_meta.and_then(|m| m.line_span), comment_opt) {
        (Some((c_start, c_end)), Some(line)) => {
            apply_surgical_replacement(&after_rhs.new_source, c_start, c_end, format!("{line}\n"))?
                .new_source
        }
        (Some((c_start, c_end)), None) => {
            apply_surgical_replacement(&after_rhs.new_source, c_start, c_end, String::new())?
                .new_source
        }
        (None, Some(line)) => {
            let fresh_tokens = Lexer::new(&after_rhs.new_source).tokenize()?;
            let fresh_racks = extract_drum_racks(&after_rhs.new_source, &fresh_tokens);
            let insert_at = fresh_racks
                .iter()
                .find(|r| r.instrument_id.eq_ignore_ascii_case(rack_id))
                .map_or(0, |r| {
                    find_declaration_line_start(&after_rhs.new_source, &r.declaration_span)
                });
            apply_surgical_replacement(
                &after_rhs.new_source,
                insert_at,
                insert_at,
                format!("{line}\n"),
            )?
            .new_source
        }
        (None, None) => after_rhs.new_source,
    };

    apply_surgical_replacement(source, 0, source.len(), final_src)
}
